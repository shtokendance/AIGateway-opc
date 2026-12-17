import {
  Button,
  Card,
  CardHeader,
  Checkbox,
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
import { Building2, Check, Copy, Eye, EyeOff, Pencil, Plus, RefreshCw, Search, Sparkles, Trash2 } from 'lucide-react';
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

  const [statusFilter, setStatusFilter] = React.useState<'all' | 'active' | 'inactive'>('all');
  const [tenantQuery, setTenantQuery] = React.useState('');
  const q = tenantQuery.trim().toLowerCase();
  const visibleTenants = tenants.filter(
    (tn) =>
      (statusFilter === 'all' || (statusFilter === 'active' ? tn.isActive : !tn.isActive)) &&
      (!q || tn.name.toLowerCase().includes(q) || tn.prefix.toLowerCase().includes(q) || (tn.description || '').toLowerCase().includes(q)),
  );

  return (
    <div className="flex flex-col gap-5">
      {/* Page Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 px-1">
        <div>
          <h1 className="text-[26px] leading-8 font-medium tracking-tight text-foreground">{t('tenants.title')}</h1>
          <p className="text-[13px] text-default-500 mt-1">{t('tenants.subtitle')}</p>
        </div>
        <div className="flex items-center gap-2">
          <Button
            isIconOnly
            size="sm"
            variant="flat"
            radius="full"
            className="w-10 h-10 bg-white dark:bg-zinc-900 border border-black/[0.06] dark:border-white/10 text-default-700 shadow-sm"
            aria-label={t('common.refresh')}
            onPress={fetchTenants}
          >
            <RefreshCw className="w-4 h-4" />
          </Button>
          <Button
            size="sm"
            radius="full"
            className="h-10 px-4 bg-[#18181b] text-white font-medium shadow-sm"
            startContent={<Plus className="w-4 h-4" />}
            onPress={() => setIsCreateOpen(true)}
          >
            {t('tenants.add')}
          </Button>
        </div>
      </div>

      {/* Tenants Card & Table */}
      <Card shadow="none" className={PRO_CARD}>
        <CardHeader className="flex flex-wrap items-center justify-between gap-3 px-5 pt-5 pb-3">
          <div className="flex items-baseline gap-2">
            <h2 className="text-lg font-medium tracking-tight text-foreground">{t('tenants.title')}</h2>
            <span className="text-sm text-default-400 tabular-nums">{visibleTenants.length}</span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-1 p-1 rounded-full bg-[#f4f4f7] dark:bg-zinc-900">
              {([
                { key: 'all', label: t('common.all'), count: tenants.length },
                { key: 'active', label: t('tenants.status_enabled'), count: tenants.filter((tn) => tn.isActive).length },
                { key: 'inactive', label: t('tenants.status_disabled'), count: tenants.filter((tn) => !tn.isActive).length },
              ] as const).map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  onClick={() => setStatusFilter(opt.key)}
                  className={`h-7 px-3 rounded-full text-xs font-medium transition-colors ${
                    statusFilter === opt.key ? 'bg-white dark:bg-zinc-800 text-foreground shadow-sm' : 'text-default-500 hover:text-foreground'
                  }`}
                >
                  {opt.label} <span className="tabular-nums opacity-70">{opt.count}</span>
                </button>
              ))}
            </div>
            <Input
              size="sm"
              variant="bordered"
              radius="full"
              isClearable
              aria-label={t('common.search')}
              placeholder={t('tenants.name')}
              value={tenantQuery}
              onValueChange={setTenantQuery}
              onClear={() => setTenantQuery('')}
              className="w-40"
              classNames={{
                inputWrapper: 'h-9 min-h-9 bg-white dark:bg-zinc-900 border-[#8e8e96] shadow-none',
                input: 'text-[13px]',
              }}
              startContent={<Search className="w-3.5 h-3.5 text-default-400" />}
            />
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
            <TableColumn width="32%">{t('tenants.name')}</TableColumn>
            <TableColumn width="16%">{t('tenants.prefix')}</TableColumn>
            <TableColumn width="15%" className="hidden md:table-cell whitespace-nowrap">{t('tenants.jwt_auth')}</TableColumn>
            <TableColumn width="13%" className="whitespace-nowrap">{t('tenants.status')}</TableColumn>
            <TableColumn width="14%" className="hidden xl:table-cell whitespace-nowrap">{t('tenants.created_at')}</TableColumn>
            <TableColumn width={176} align="end">{t('tenants.actions')}</TableColumn>
          </TableHeader>
          <TableBody>
            {visibleTenants.map((tenant) => (
              <TableRow key={tenant.id}>
                <TableCell>
                  <div className="flex items-center gap-3 min-w-0">
                    <div className="w-9 h-9 rounded-xl border border-black/[0.04] bg-lavender-soft text-lavender-ink flex items-center justify-center shrink-0">
                      <Building2 className="w-4 h-4" />
                    </div>
                    <div className="flex flex-col gap-0.5 min-w-0">
                      <span className="text-sm font-medium text-foreground truncate" title={tenant.name}>
                        {tenant.name}
                      </span>
                      <span className="text-xs text-default-500 truncate" title={tenant.description || ''}>
                        {tenant.description || t('tenants.no_description')}
                      </span>
                    </div>
                  </div>
                </TableCell>
                <TableCell>
                  <Code size="sm" className="max-w-full truncate text-[11px] bg-lavender-soft text-lavender-ink">{tenant.prefix}</Code>
                </TableCell>
                <TableCell className="hidden md:table-cell">
                  <div className="inline-flex items-center gap-1.5">
                    <span className={`inline-flex items-center gap-1.5 h-6 px-2.5 rounded-full text-xs font-medium whitespace-nowrap ${tenant.hasJwtSecret ? 'bg-lavender-soft text-lavender-ink' : 'bg-[#f4f4f7] text-default-500'}`}>
                      {tenant.hasJwtSecret ? t('tenants.jwt_enabled') : t('tenants.jwt_disabled')}
                    </span>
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
                  <span className={`inline-flex items-center gap-1.5 h-6 px-2.5 rounded-full text-xs font-medium whitespace-nowrap ${tenant.isActive ? 'bg-lime text-lime-ink' : 'bg-[#f4f4f7] text-default-500'}`}>
                    <span className={`w-1.5 h-1.5 rounded-full ${tenant.isActive ? 'bg-lime-ink' : 'bg-default-400'}`} />
                    {tenant.isActive ? t('tenants.status_enabled') : t('tenants.status_disabled')}
                  </span>
                </TableCell>
                <TableCell className="hidden xl:table-cell whitespace-nowrap text-xs text-default-500">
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
