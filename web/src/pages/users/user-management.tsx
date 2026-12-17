import {
  Avatar,
  Button,
  Card,
  CardHeader,
  Checkbox,
  Input,
  Modal,
  ModalBody,
  ModalContent,
  ModalFooter,
  ModalHeader,
  Select,
  SelectItem,
  Spinner,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableColumn,
  TableHeader,
  TableRow,
} from '@heroui/react';
import { Pencil, Plus, RefreshCw, Search, Trash2 } from 'lucide-react';
import React, { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import {
  createUser,
  deleteUser,
  getTenants,
  getUsers,
  getUserWithTenants,
  toggleUserStatus,
  updateUser,
} from '@/services/api';
import { CreateUserForm, Tenant, UpdateUserForm, User } from '@/types/user';
import { FAST_MODAL_PROPS } from '@/utils/modal';
import { PRO_BUTTON, PRO_CARD, PRO_MODAL_CLASSNAMES, PRO_TABLE_CLASSNAMES } from '@/utils/ui';

export function UserManagement() {
  const { t } = useTranslation();
  const [users, setUsers] = useState<User[]>([]);
  const [tenants, setTenants] = useState<Tenant[]>([]);
  const [loading, setLoading] = useState(true);
  const [selectedUser, setSelectedUser] = useState<User | null>(null);
  const [userToDelete, setUserToDelete] = useState<string>('');
  const [isCreateOpen, setIsCreateOpen] = useState(false);
  const [isUpdateOpen, setIsUpdateOpen] = useState(false);
  const [isDeleteOpen, setIsDeleteOpen] = useState(false);

  const [createForm, setCreateForm] = useState<CreateUserForm>({
    username: '',
    password: '',
    role: 'normal',
    tenantIds: [],
  });
  const [updateForm, setUpdateForm] = useState<UpdateUserForm>({
    username: '',
    tenantIds: [],
  });

  const fetchTenants = useCallback(async () => {
    try {
      const data = await getTenants();
      setTenants(data);
    } catch {
      // Error already handled in API
    }
  }, []);

  const fetchUsers = useCallback(async () => {
    try {
      const data = await getUsers();
      setUsers(data);
    } catch {
      // Error already handled in API
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    fetchUsers();
    fetchTenants();
  }, [fetchUsers, fetchTenants]);

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      await createUser(createForm);
      setIsCreateOpen(false);
      fetchUsers();
      setCreateForm({ username: '', password: '', role: 'normal', tenantIds: [] });
    } catch {
      // Error already handled in API
    }
  };

  const handleUpdate = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedUser) return;
    try {
      await updateUser(updateForm);
      setIsUpdateOpen(false);
      fetchUsers();
      setSelectedUser(null);
      setUpdateForm({ username: '', tenantIds: [] });
    } catch {
      // Error already handled in API
    }
  };

  const openDeleteConfirm = (username: string) => {
    setUserToDelete(username);
    setIsDeleteOpen(true);
  };

  const handleDelete = async () => {
    try {
      await deleteUser(userToDelete);
      setIsDeleteOpen(false);
      fetchUsers();
    } catch {
      // Error already handled in API
    }
  };

  const handleEdit = async (user: User) => {
    try {
      const userData = await getUserWithTenants(user.username);
      setSelectedUser(userData);
      setUpdateForm({
        username: userData.username,
        role: userData.role,
        isActive: userData.isActive,
        tenantIds: userData.tenants?.map((tn: Tenant) => tn.id) || [],
      });
      setIsUpdateOpen(true);
    } catch {
      // Error already handled in API
    }
  };

  const handleToggleStatus = async (user: User) => {
    try {
      await toggleUserStatus(user.username, !user.isActive);
      fetchUsers();
    } catch {
      // Error already handled in API
    }
  };

  const toggleCreateTenant = (id: number, checked: boolean) => {
    const curr = createForm.tenantIds || [];
    setCreateForm({
      ...createForm,
      tenantIds: checked ? [...curr, id] : curr.filter((x) => x !== id),
    });
  };

  const toggleUpdateTenant = (id: number, checked: boolean) => {
    const curr = updateForm.tenantIds || [];
    setUpdateForm({
      ...updateForm,
      tenantIds: checked ? [...curr, id] : curr.filter((x) => x !== id),
    });
  };

  const activeTenants = tenants.filter((tn) => tn.isActive);
  const [roleFilter, setRoleFilter] = React.useState<'all' | 'admin' | 'normal'>('all');
  const [userQuery, setUserQuery] = React.useState('');
  const visibleUsers = users.filter((u) =>
    (roleFilter === 'all' || u.role === roleFilter) &&
    (!userQuery.trim() || u.username.toLowerCase().includes(userQuery.trim().toLowerCase())),
  );

  return (
    <div className="flex flex-col gap-5">
      {/* Page Header */}
      <div className="flex flex-wrap items-center justify-between gap-3 px-1">
        <div>
          <h1 className="text-[26px] leading-8 font-medium tracking-tight text-foreground">{t('users.title')}</h1>
          <p className="text-[13px] text-default-500 mt-1">{t('users.subtitle')}</p>
        </div>
        <div className="flex items-center gap-2">
          <Button
            isIconOnly
            size="sm"
            variant="flat"
            radius="full"
            className="w-10 h-10 bg-white dark:bg-zinc-900 border border-black/[0.06] dark:border-white/10 text-default-700 shadow-sm"
            aria-label={t('common.refresh')}
            onPress={fetchUsers}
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
            {t('users.add')}
          </Button>
        </div>
      </div>

      {/* Users Card & Table */}
      <Card shadow="none" className={PRO_CARD}>
        <CardHeader className="flex flex-wrap items-center justify-between gap-3 px-5 pt-5 pb-3">
          <div className="flex items-baseline gap-2">
            <h2 className="text-lg font-medium tracking-tight text-foreground">{t('users.title')}</h2>
            <span className="text-sm text-default-400 tabular-nums">{visibleUsers.length}</span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-1 p-1 rounded-full bg-[#f4f4f7] dark:bg-zinc-900">
              {([
                { key: 'all', label: t('common.all'), count: users.length },
                { key: 'admin', label: t('users.role_admin'), count: users.filter((u) => u.role === 'admin').length },
                { key: 'normal', label: t('users.role_normal'), count: users.filter((u) => u.role === 'normal').length },
              ] as const).map((opt) => (
                <button
                  key={opt.key}
                  type="button"
                  onClick={() => setRoleFilter(opt.key)}
                  className={`h-7 px-3 rounded-full text-xs font-medium transition-colors ${
                    roleFilter === opt.key ? 'bg-white dark:bg-zinc-800 text-foreground shadow-sm' : 'text-default-500 hover:text-foreground'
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
              placeholder={t('users.username')}
              value={userQuery}
              onValueChange={setUserQuery}
              onClear={() => setUserQuery('')}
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
        ) : users.length === 0 ? (
          <div className="p-16 text-center text-sm text-default-500">
            {t('common.no_data')}
          </div>
        ) : (
        <Table
          removeWrapper
          aria-label={t('users.title')}
          shadow="none"
          classNames={{
            ...PRO_TABLE_CLASSNAMES,
            table: 'table-fixed w-full',
            td: `${PRO_TABLE_CLASSNAMES.td} overflow-hidden`,
          }}
        >
          <TableHeader>
            <TableColumn width="28%">{t('users.username')}</TableColumn>
            <TableColumn width="15%" className="whitespace-nowrap">{t('users.role')}</TableColumn>
            <TableColumn width="15%" className="whitespace-nowrap">{t('users.status')}</TableColumn>
            <TableColumn>{t('users.created_at')}</TableColumn>
            <TableColumn width={170} align="end">{t('users.actions')}</TableColumn>
          </TableHeader>
          <TableBody>
            {visibleUsers.map((user) => (
              <TableRow key={user.id}>
                <TableCell>
                  <div className="flex items-center gap-2.5">
                    <Avatar
                      size="sm"
                      name={user.username.charAt(0).toUpperCase()}
                      classNames={{
                        base: 'bg-lavender-soft text-lavender-ink font-medium shrink-0',
                      }}
                    />
                    <span className="text-sm font-medium text-foreground truncate">{user.username}</span>
                  </div>
                </TableCell>
                <TableCell>
                  <span className={`inline-flex items-center h-6 px-2.5 rounded-full text-xs font-medium whitespace-nowrap ${user.role === 'admin' ? 'bg-[#18181b] text-white' : 'bg-lavender-soft text-lavender-ink'}`}>
                    {user.role === 'admin' ? t('users.role_admin') : t('users.role_normal')}
                  </span>
                </TableCell>
                <TableCell>
                  <span className={`inline-flex items-center gap-1.5 h-6 px-2.5 rounded-full text-xs font-medium whitespace-nowrap ${user.isActive ? 'bg-lime text-lime-ink' : 'bg-[#f4f4f7] text-default-500'}`}>
                    <span className={`w-1.5 h-1.5 rounded-full ${user.isActive ? 'bg-lime-ink' : 'bg-default-400'}`} />
                    {user.isActive ? t('users.status_enabled') : t('users.status_disabled')}
                  </span>
                </TableCell>
                <TableCell className="whitespace-nowrap text-sm text-default-500">
                  {new Date(user.createdAt).toLocaleString()}
                </TableCell>
                <TableCell>
                  <div className="inline-flex items-center justify-end gap-1">
                    <Button
                      size="sm"
                      variant="flat"
                      radius="lg"
                      className="h-7 px-2 text-xs"
                      onPress={() => handleToggleStatus(user)}
                    >
                      {user.isActive ? t('users.status_disabled') : t('users.status_enabled')}
                    </Button>
                    <Button
                      isIconOnly
                      size="sm"
                      radius="lg"
                      variant="light"
                      className="h-7 w-7 min-w-7 text-default-400 hover:text-foreground hover:bg-default-100"
                      aria-label={t('users.edit')}
                      onPress={() => handleEdit(user)}
                    >
                      <Pencil className="w-3.5 h-3.5" />
                    </Button>
                    <Button
                      isIconOnly
                      size="sm"
                      radius="lg"
                      variant="light"
                      className="h-7 w-7 min-w-7 text-default-400 hover:text-danger hover:bg-danger-50 dark:hover:bg-danger/15"
                      aria-label={t('users.delete')}
                      onPress={() => openDeleteConfirm(user.username)}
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

      {/* Create User Modal */}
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
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>{t('users.add')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} flex flex-col gap-4`}>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    isRequired
                    label={t('users.username')}
                    placeholder={t('users.username_placeholder', '请输入用户名')}
                    value={createForm.username}
                    onValueChange={(val) => setCreateForm({ ...createForm, username: val })}
                  />
                  <Input
                    type="password"
                    variant="bordered"
                    labelPlacement="outside"
                    isRequired
                    label={t('users.password')}
                    placeholder={t('users.password_create_placeholder', '请输入初始密码')}
                    value={createForm.password}
                    onValueChange={(val) => setCreateForm({ ...createForm, password: val })}
                  />
                </div>

                <Select
                  variant="bordered"
                  labelPlacement="outside"
                  disallowEmptySelection
                  label={t('users.role')}
                  selectedKeys={[createForm.role]}
                  onSelectionChange={(keys) => {
                    const newRole = Array.from(keys)[0] as 'admin' | 'normal' | undefined;
                    if (!newRole) return;
                    setCreateForm({
                      ...createForm,
                      role: newRole,
                      tenantIds: newRole === 'admin' ? [] : createForm.tenantIds,
                    });
                  }}
                >
                  <SelectItem key="admin">{t('users.role_admin')}</SelectItem>
                  <SelectItem key="normal">{t('users.role_normal')}</SelectItem>
                </Select>

                {createForm.role === 'normal' && (
                  <div className="space-y-1.5">
                    <div className="text-sm font-medium text-foreground">
                      {t('users.select_tenants')}
                    </div>
                    <div className="max-h-44 overflow-y-auto rounded-xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-3 flex flex-wrap gap-3">
                      {activeTenants.map((tn) => (
                        <Checkbox
                          key={tn.id}
                          size="sm"
                          isSelected={(createForm.tenantIds || []).includes(tn.id)}
                          onValueChange={(checked) => toggleCreateTenant(tn.id, checked)}
                        >
                          <span className="text-sm">
                            {tn.name} ({tn.prefix})
                          </span>
                        </Checkbox>
                      ))}
                    </div>
                  </div>
                )}
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button
                  type="submit"
                  color="primary"
                  radius="full"
                  className={PRO_BUTTON.primary}
                  isDisabled={
                    !createForm.username ||
                    !createForm.password ||
                    (createForm.role === 'normal' &&
                      (!createForm.tenantIds || createForm.tenantIds.length === 0))
                  }
                >
                  {t('common.create')}
                </Button>
              </ModalFooter>
            </form>
          )}
        </ModalContent>
      </Modal>

      {/* Update User Modal */}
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
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>{t('users.edit')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} flex flex-col gap-4`}>
                <div className="grid grid-cols-1 sm:grid-cols-2 gap-4 items-end">
                  <Input
                    variant="bordered"
                    labelPlacement="outside"
                    isReadOnly
                    label={t('users.username')}
                    placeholder=" "
                    value={updateForm.username}
                  />
                  <Input
                    type="password"
                    variant="bordered"
                    labelPlacement="outside"
                    label={t('users.password')}
                    placeholder={t('users.password_placeholder')}
                    value={updateForm.password || ''}
                    onValueChange={(val) => setUpdateForm({ ...updateForm, password: val })}
                  />
                  <Select
                    variant="bordered"
                    labelPlacement="outside"
                    disallowEmptySelection
                    label={t('users.role')}
                    selectedKeys={[updateForm.role || 'normal']}
                    onSelectionChange={(keys) => {
                      const newRole = Array.from(keys)[0] as 'admin' | 'normal' | undefined;
                      if (!newRole) return;
                      setUpdateForm({
                        ...updateForm,
                        role: newRole,
                        tenantIds: newRole === 'admin' ? [] : updateForm.tenantIds,
                      });
                    }}
                  >
                    <SelectItem key="admin">{t('users.role_admin')}</SelectItem>
                    <SelectItem key="normal">{t('users.role_normal')}</SelectItem>
                  </Select>

                  <div className="pb-1.5">
                    <Switch
                      size="sm"
                      isSelected={Boolean(updateForm.isActive)}
                      onValueChange={(checked) =>
                        setUpdateForm({ ...updateForm, isActive: checked })
                      }
                    >
                      <span className="text-sm font-medium">
                        {updateForm.isActive
                          ? t('users.status_enabled')
                          : t('users.status_disabled')}
                      </span>
                    </Switch>
                  </div>
                </div>

                {updateForm.role === 'normal' && (
                  <div className="space-y-1.5">
                    <div className="text-sm font-medium text-foreground">
                      {t('users.select_tenants')}
                    </div>
                    <div className="max-h-44 overflow-y-auto rounded-xl border border-black/[0.05] bg-[#f7f7f9] dark:bg-zinc-900 p-3 flex flex-wrap gap-3">
                      {activeTenants.map((tn) => (
                        <Checkbox
                          key={tn.id}
                          size="sm"
                          isSelected={(updateForm.tenantIds || []).includes(tn.id)}
                          onValueChange={(checked) => toggleUpdateTenant(tn.id, checked)}
                        >
                          <span className="text-sm">
                            {tn.name} ({tn.prefix})
                          </span>
                        </Checkbox>
                      ))}
                    </div>
                  </div>
                )}
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button type="submit" color="primary" radius="full" className={PRO_BUTTON.primary}>
                  {t('common.save')}
                </Button>
              </ModalFooter>
            </form>
          )}
        </ModalContent>
      </Modal>

      {/* Delete User Modal */}
      <Modal isOpen={isDeleteOpen} onOpenChange={setIsDeleteOpen} size="sm" {...FAST_MODAL_PROPS}>
        <ModalContent>
          {(onClose) => (
            <>
              <ModalHeader className={PRO_MODAL_CLASSNAMES.header}>{t('users.delete_title')}</ModalHeader>
              <ModalBody className={`${PRO_MODAL_CLASSNAMES.body} space-y-2`}>
                <p className="text-sm text-default-700">{t('users.confirm_delete')}</p>
                <p className="text-sm font-semibold text-danger">{userToDelete}</p>
              </ModalBody>
              <ModalFooter className={PRO_MODAL_CLASSNAMES.footer}>
                <Button variant="flat" radius="full" className={PRO_BUTTON.secondary} onPress={onClose}>
                  {t('common.cancel')}
                </Button>
                <Button color="danger" radius="full" className={PRO_BUTTON.primary} onPress={handleDelete}>
                  {t('users.delete')}
                </Button>
              </ModalFooter>
            </>
          )}
        </ModalContent>
      </Modal>
    </div>
  );
}
