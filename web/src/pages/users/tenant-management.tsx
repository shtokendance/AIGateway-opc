import {
  Button,
  Card,
  CardHeader,
  Checkbox,
  Chip,
  Code,
  Input,
  Modal,
  ModalBody,
  ModalContent,
  ModalFooter,
  ModalHeader,
  Spinner,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableColumn,
  TableHeader,
  TableRow,
  Textarea,
  Tooltip,
} from '@heroui/react';
import { Check, Copy, Eye, EyeOff, Pencil, Plus, RefreshCw, Sparkles, Trash2 } from 'lucide-react';
import React, { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { createTenant, deleteTenant, getTenants, updateTenant } from '@/services/api';
import { CreateTenantForm, Tenant, UpdateTenantForm } from '@/types/user';
import { FAST_MODAL_PROPS } from '@/utils/modal';
import { toast } from '@/utils/toast';
import { PRO_BUTTON, PRO_CARD, PRO_MODAL_CLASSNAMES, PRO_TABLE_CLASSNAMES } from '@/utils/ui';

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
    return window.btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  };

  const fetchTenants = useCallback(async () => {
    try {
      const data = await getTenants();
      setTenants(data);
    } catch {
      // Error already handled in API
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
      // Error already handled in API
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
      // Error already handled in API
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
      // Error already handled in API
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
      // Error already handled in API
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
    <div className="flex flex-col gap-4">
      {/* Page Header */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-xl font-semibold tracking-tight text-foreground">{t('tenants.title')}</h1>
          <p className="text-[13px] text-default-500 mt-0.5">{t('tenants.subtitle')}</p>
        </div>
        <div className="flex items-center gap-2">
          <Button
            size="sm"
            variant="flat"
            radius="full"
            className={PRO_BUTTON.secondary}
            startContent={<RefreshCw className="w-3.5 h-3.5" />}
            onPress={fetchTenants}
          >
            {t('common.refresh')}
          </Button>
          <Button
            size="sm"
            color="primary"
            radius="full"
            className={PRO_BUTTON.primary}
            startContent={<Plus className="w-4 h-4" />}
            onPress={() => setIsCreateOpen(true)}
          >
            {t('tenants.add')}
          </Button>
        </div>
      </div>

      {/* Tenants Card & Table */}
      <Card shadow="none" className={PRO_CARD}>
        <CardHeader className="flex items-center justify-between gap-3 px-4 py-3 border-b border-divider">
          <div className="flex items-center gap-2">
            <h2 className="text-sm font-semibold text-foreground">{t('tenants.title')}</h2>
            <span className="px-1.5 py-0.5 rounded-md bg-default-100 text-default-600 text-[11px] font-medium tabular-nums">
              {tenants.length}
            </span>
          </div>
        </CardHeader>
        {loading ? (
          <div className="flex items-center justify-center py-16">
            <Spinner label={t('common.loading')} color="primary" />
          </div>
        ) : tenants.length === 0 ? (
          <div className="p-16 text-center text-sm text-default-500">
            {t('common.no_data')}
          </div>
        ) : (
        <Table
          removeWrapper
          aria-label={t('tenants.title')}
          shadow="none"
          classNames={{
            ...PRO_TABLE_CLASSNAMES,
            table: 'table-fixed w-full',
            td: `${PRO_TABLE_CLASSNAMES.td} overflow-hidden`,
          }}
        >
          <TableHeader>
            <TableColumn width={92}>{t('tenants.name')}</TableColumn>
            <TableColumn width={104}>{t('tenants.prefix')}</TableColumn>
            <TableColumn>{t('tenants.description')}</TableColumn>
            <TableColumn width={96}>{t('tenants.jwt_auth')}</TableColumn>
            <TableColumn width={88}>{t('tenants.status')}</TableColumn>
            <TableColumn width={132}>{t('tenants.created_at')}</TableColumn>
            <TableColumn width={136} align="end">{t('tenants.actions')}</TableColumn>
          </TableHeader>
          <TableBody>
            {tenants.map((tenant) => (
              <TableRow key={tenant.id}>
                <TableCell>
                  <span className="block truncate text-[13px] font-semibold text-foreground" title={tenant.name}>
                    {tenant.name}
                  </span>
                </TableCell>
                <TableCell>
                  <Code size="sm" className="max-w-full truncate text-[11px]">{tenant.prefix}</Code>
                </TableCell>
                <TableCell>
                  {tenant.description ? (
                    <span className="block truncate text-xs text-default-500" title={tenant.description}>
                      {tenant.description}
                    </span>
                  ) : (
                    <span className="text-xs text-default-400">{t('tenants.no_description')}</span>
                  )}
                </TableCell>
                <TableCell>
                  <div className="inline-flex items-center gap-1.5">
                    <Chip
                      size="sm"
                      variant="dot"
                      color={tenant.hasJwtSecret ? 'success' : 'default'}
                    >
                      {tenant.hasJwtSecret ? t('tenants.jwt_enabled') : t('tenants.jwt_disabled')}
                    </Chip>
                    {tenant.hasJwtSecret && tenant.jwtSecretKey && (
                      <Tooltip content={t('tenants.jwt_secret_copy')}>
                        <Button
                          isIconOnly
                          size="sm"
                          variant="light"
                          aria-label={t('tenants.jwt_secret_copy')}
                          onPress={() => copySecret(tenant.jwtSecretKey || '', `row-${tenant.id}`)}
                        >
                          {copiedKey === `row-${tenant.id}` ? (
                            <Check className="w-3.5 h-3.5 text-success" />
                          ) : (
                            <Copy className="w-3.5 h-3.5 text-default-500" />
                          )}
                        </Button>
                      </Tooltip>
                    )}
                  </div>
                </TableCell>
                <TableCell>
                  <Chip size="sm" variant="dot" color={tenant.isActive ? 'success' : 'danger'}>
                    {tenant.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}
                  </Chip>
                </TableCell>
                <TableCell className="whitespace-nowrap text-xs text-default-500">
                  {new Date(tenant.createdAt).toLocaleDateString()}
                </TableCell>
                <TableCell>
                  <div className="inline-flex items-center justify-end gap-1">
                    <Button
                      size="sm"
                      variant="flat"
                      radius="lg"
                      className="h-7 px-2 text-xs"
                      onPress={() => handleToggleStatus(tenant)}
                    >
                      {tenant.isActive ? t('tenants.status_disabled') : t('tenants.status_enabled')}
                    </Button>
                    <Button
                      isIconOnly
                      size="sm"
                      radius="lg"
                      variant="light"
                      className="h-7 w-7 min-w-7 text-default-400 hover:text-foreground hover:bg-default-100"
                      aria-label={t('tenants.edit')}
                      onPress={() => handleEdit(tenant)}
                    >
                      <Pencil className="w-3.5 h-3.5" />
                    </Button>
                    <Button
                      isIconOnly
                      size="sm"
                      radius="lg"
                      variant="light"
                      className="h-7 w-7 min-w-7 text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                      aria-label={t('tenants.delete')}
                      onPress={() => openDeleteConfirm(tenant.name)}
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </Button>
                  </div>
                </TableCell>
              </TableRow>
            ))}
          </TableBody>
        </Table>
        )}
      </Card>

      {/* Create Tenant Modal */}
      <Modal
        isOpen={isCreateOpen}
        onOpenChange={setIsCreateOpen}
        scrollBehavior="inside"
        size="lg"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {(onClose) => (
            <form onSubmit={handleCreate}>
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>{t('tenants.add')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} flex flex-col gap-4`}>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    isRequired
                    label={t('tenants.name')}
                    placeholder={t('tenants.name_placeholder')}
                    value={createForm.name}
                    onValueChange={(val) => setCreateForm({ ...createForm, name: val })}
                  />
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    isRequired
                    label={t('tenants.prefix')}
                    placeholder={t('tenants.prefix_placeholder')}
                    value={createForm.prefix}
                    onValueChange={(val) =>
                      setCreateForm({ ...createForm, prefix: formatPrefix(val) })
                    }
                  />
                </div>

                <Textarea
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('tenants.description')}
                  value={createForm.description}
                  onValueChange={(val) => setCreateForm({ ...createForm, description: val })}
                />

                <div className="flex items-end gap-2">
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    className="flex-1"
                    type={showCreateSecret ? 'text' : 'password'}
                    label={t('tenants.jwt_secret_key')}
                    placeholder={t('tenants.jwt_secret_placeholder')}
                    description={t('tenants.jwt_secret_hint')}
                    value={createForm.jwtSecretKey || ''}
                    onValueChange={(val) => setCreateForm({ ...createForm, jwtSecretKey: val })}
                    endContent={
                      <div className="flex items-center gap-1">
                        {createForm.jwtSecretKey && (
                          <button
                            type="button"
                            title={t('tenants.jwt_secret_copy')}
                            onClick={() => copySecret(createForm.jwtSecretKey || '', 'create')}
                            className="text-default-400 hover:text-foreground focus:outline-none p-0.5"
                          >
                            {copiedKey === 'create' ? (
                              <Check className="w-4 h-4 text-success" />
                            ) : (
                              <Copy className="w-4 h-4" />
                            )}
                          </button>
                        )}
                        <button
                          type="button"
                          onClick={() => setShowCreateSecret(!showCreateSecret)}
                          className="text-default-400 hover:text-foreground focus:outline-none p-0.5"
                        >
                          {showCreateSecret ? (
                            <EyeOff className="w-4 h-4" />
                          ) : (
                            <Eye className="w-4 h-4" />
                          )}
                        </button>
                      </div>
                    }
                  />
                  <Button
                    size="sm"
                    variant="flat"
                    color="primary"
                    className="mb-6"
                    startContent={<Sparkles className="w-3.5 h-3.5" />}
                    onPress={() => {
                      setCreateForm({ ...createForm, jwtSecretKey: generateRandomSecret() });
                      setShowCreateSecret(true);
                    }}
                  >
                    {t('tenants.jwt_secret_generate')}
                  </Button>
                </div>
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button type="submit" color="primary" radius="full" className={PRO_BUTTON.primary}>
                  {t('tenants.add')}
                </Button>
              </ModalFooter>
            </form>
          )}
        </ModalContent>
      </Modal>

      {/* Update Tenant Modal */}
      <Modal
        isOpen={isUpdateOpen}
        onOpenChange={setIsUpdateOpen}
        scrollBehavior="inside"
        size="lg"
        {...FAST_MODAL_PROPS}
      >
        <ModalContent>
          {(onClose) => (
            <form onSubmit={handleUpdate}>
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>{t('tenants.edit')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} flex flex-col gap-4`}>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    isReadOnly
                    label={t('tenants.name')}
                    placeholder=" "
                    value={updateForm.name}
                  />
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    label={t('tenants.prefix')}
                    placeholder={t('tenants.prefix_placeholder')}
                    value={updateForm.prefix || ''}
                    onValueChange={(val) =>
                      setUpdateForm({ ...updateForm, prefix: formatPrefix(val) })
                    }
                  />
                </div>

                <Textarea
                  variant="bordered"
                  labelPlacement="outside"
                  label={t('tenants.description')}
                  value={updateForm.description || ''}
                  onValueChange={(val) => setUpdateForm({ ...updateForm, description: val })}
                />

                <div className="space-y-2">
                  <div className="flex items-end gap-2">
                    <Input
                      variant="bordered"
                      labelPlacement="outside"
                      className="flex-1"
                      type={showUpdateSecret ? 'text' : 'password'}
                      isDisabled={clearUpdateSecret}
                      label={t('tenants.jwt_secret_key')}
                      placeholder={
                        selectedTenant?.hasJwtSecret
                          ? t('tenants.jwt_secret_edit_placeholder')
                          : t('tenants.jwt_secret_placeholder')
                      }
                      description={t('tenants.jwt_secret_hint')}
                      value={updateForm.jwtSecretKey || ''}
                      onValueChange={(val) => setUpdateForm({ ...updateForm, jwtSecretKey: val })}
                      endContent={
                        <div className="flex items-center gap-1">
                          {updateForm.jwtSecretKey && !clearUpdateSecret && (
                            <button
                              type="button"
                              title={t('tenants.jwt_secret_copy')}
                              onClick={() => copySecret(updateForm.jwtSecretKey || '', 'update')}
                              className="text-default-400 hover:text-foreground focus:outline-none p-0.5"
                            >
                              {copiedKey === 'update' ? (
                                <Check className="w-4 h-4 text-success" />
                              ) : (
                                <Copy className="w-4 h-4" />
                              )}
                            </button>
                          )}
                          <button
                            type="button"
                            onClick={() => setShowUpdateSecret(!showUpdateSecret)}
                            className="text-default-400 hover:text-foreground focus:outline-none p-0.5"
                          >
                            {showUpdateSecret ? (
                              <EyeOff className="w-4 h-4" />
                            ) : (
                              <Eye className="w-4 h-4" />
                            )}
                          </button>
                        </div>
                      }
                    />
                    <Button
                      size="sm"
                      variant="flat"
                      color="primary"
                      className="mb-6"
                      isDisabled={clearUpdateSecret}
                      startContent={<Sparkles className="w-3.5 h-3.5" />}
                      onPress={() => {
                        setUpdateForm({ ...updateForm, jwtSecretKey: generateRandomSecret() });
                        setShowUpdateSecret(true);
                      }}
                    >
                      {t('tenants.jwt_secret_generate')}
                    </Button>
                  </div>

                  {selectedTenant?.hasJwtSecret && (
                    <Checkbox
                      size="sm"
                      color="danger"
                      isSelected={clearUpdateSecret}
                      onValueChange={(checked) => {
                        setClearUpdateSecret(checked);
                        if (checked) {
                          setUpdateForm({ ...updateForm, jwtSecretKey: '' });
                        }
                      }}
                    >
                      <span className="text-xs text-danger">{t('tenants.jwt_secret_clear')}</span>
                    </Checkbox>
                  )}
                </div>

                <div>
                  <Switch
                    size="sm"
                    isSelected={Boolean(updateForm.isActive)}
                    onValueChange={(checked) =>
                      setUpdateForm({ ...updateForm, isActive: checked })
                    }
                  >
                    <span className="text-sm font-medium">
                      {updateForm.isActive
                        ? t('tenants.status_enabled')
                        : t('tenants.status_disabled')}
                    </span>
                  </Switch>
                </div>
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button type="submit" color="primary" radius="full" className={PRO_BUTTON.primary}>
                  {t('tenants.save')}
                </Button>
              </ModalFooter>
            </form>
          )}
        </ModalContent>
      </Modal>

      {/* Delete Tenant Modal */}
      <Modal isOpen={isDeleteOpen} onOpenChange={setIsDeleteOpen} size="sm" {...FAST_MODAL_PROPS}>
        <ModalContent>
          {(onClose) => (
            <>
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>
                {t('tenants.delete_title')}
              </ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} space-y-2`}>
                <p className="text-sm text-default-700">{t('tenants.confirm_delete')}</p>
                <p className="text-sm font-semibold text-danger">{tenantToDelete}</p>
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button color="danger" radius="full" className={PRO_BUTTON.primary} onPress={handleDelete}>
                  {t('tenants.delete')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>
    </div>
  );
}
