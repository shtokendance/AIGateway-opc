import { useEffect, useState, useCallback } from 'react';
import { useTranslation } from 'react-i18next';

import LocalIcon from '@/components/LocalIcon';
import { getUsers, createUser, updateUser, deleteUser, toggleUserStatus, getTenants, getUserWithTenants } from '@/services/api';
import { User, Tenant, CreateUserForm, UpdateUserForm } from '@/types/user';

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
      // Error already handled in the API function
    }
  }, []);

  const fetchUsers = useCallback(async () => {
    try {
      const data = await getUsers();
      setUsers(data);
    } catch {
      // Error already handled in the API function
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
      // Error already handled in the API function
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
      // Error already handled in the API function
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
      // Error already handled in the API function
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
      // Error already handled in the API function
    }
  };

  const handleToggleStatus = async (user: User) => {
    try {
      await toggleUserStatus(user.username, !user.isActive);
      fetchUsers();
    } catch {
      // Error already handled in the API function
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

  return (
    <div>
      <div className="page-head">
        <h1>{t('users.title')}</h1>
        <div className="row">
          <button type="button" className="small" onClick={fetchUsers}>
            <LocalIcon icon="lucide:refresh-cw" width={15} height={15} />
            {t('common.refresh', 'Refresh')}
          </button>
          <button type="button" className="primary" onClick={() => setIsCreateOpen(true)}>
            <LocalIcon icon="lucide:plus" width={16} height={16} />
            {t('users.add')}
          </button>
        </div>
      </div>

      {loading ? (
        <p className="placeholder">{t('common.loading')}</p>
      ) : users.length === 0 ? (
        <div className="empty">{t('common.no_data', 'No users')}</div>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th>{t('users.username')}</th>
                <th>{t('users.role')}</th>
                <th>{t('users.status')}</th>
                <th>{t('users.created_at')}</th>
                <th className="actions">{t('users.actions')}</th>
              </tr>
            </thead>
            <tbody>
              {users.map((user) => (
                <tr key={user.id}>
                  <td><strong>{user.username}</strong></td>
                  <td>
                    <span className="chip">
                      {user.role === 'admin' ? t('users.role_admin') : t('users.role_normal')}
                    </span>
                  </td>
                  <td>
                    <span className={`status ${user.isActive ? 'good' : 'critical'}`}>
                      {user.isActive ? t('users.status_enabled') : t('users.status_disabled')}
                    </span>
                  </td>
                  <td className="nowrap">{new Date(user.createdAt).toLocaleString()}</td>
                  <td className="actions">
                    <div className="row" style={{ display: 'inline-flex', gap: '6px' }}>
                      <button
                        type="button"
                        className="small"
                        onClick={() => handleToggleStatus(user)}
                      >
                        {user.isActive ? t('users.status_disabled') : t('users.status_enabled')}
                      </button>
                      <button
                        type="button"
                        className="small"
                        onClick={() => handleEdit(user)}
                      >
                        {t('users.edit')}
                      </button>
                      <button
                        type="button"
                        className="small danger"
                        onClick={() => openDeleteConfirm(user.username)}
                      >
                        {t('users.delete')}
                      </button>
                    </div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {/* Create User Dialog */}
      {isCreateOpen && (
        <div className="h5i-backdrop" onClick={() => setIsCreateOpen(false)}>
          <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <form onSubmit={handleCreate}>
              <h2>{t('users.add')}</h2>
              <div className="form-grid">
                <label className="field">
                  <span>{t('users.username')}</span>
                  <input
                    type="text"
                    required
                    value={createForm.username}
                    onChange={(e) => setCreateForm({ ...createForm, username: e.target.value })}
                  />
                </label>
                <label className="field">
                  <span>{t('users.password')}</span>
                  <input
                    type="password"
                    required
                    value={createForm.password}
                    onChange={(e) => setCreateForm({ ...createForm, password: e.target.value })}
                  />
                </label>
                <label className="field wide">
                  <span>{t('users.role')}</span>
                  <select
                    value={createForm.role}
                    onChange={(e) => {
                      const newRole = e.target.value as 'admin' | 'normal';
                      setCreateForm({
                        ...createForm,
                        role: newRole,
                        tenantIds: newRole === 'admin' ? [] : createForm.tenantIds,
                      });
                    }}
                  >
                    <option value="admin">{t('users.role_admin')}</option>
                    <option value="normal">{t('users.role_normal')}</option>
                  </select>
                </label>

                {createForm.role === 'normal' && (
                  <div className="field wide">
                    <span>{t('users.select_tenants')}</span>
                    <div className="model-picks">
                      {activeTenants.map((tn) => (
                        <label key={tn.id} className="check">
                          <input
                            type="checkbox"
                            checked={(createForm.tenantIds || []).includes(tn.id)}
                            onChange={(e) => toggleCreateTenant(tn.id, e.target.checked)}
                          />
                          <span>{tn.name} ({tn.prefix})</span>
                        </label>
                      ))}
                    </div>
                  </div>
                )}
              </div>
              <div className="dialog-actions">
                <button type="button" onClick={() => setIsCreateOpen(false)}>
                  {t('common.cancel')}
                </button>
                <button
                  type="submit"
                  className="primary"
                  disabled={
                    !createForm.username ||
                    !createForm.password ||
                    (createForm.role === 'normal' && (!createForm.tenantIds || createForm.tenantIds.length === 0))
                  }
                >
                  {t('common.create')}
                </button>
              </div>
            </form>
          </div>
        </div>
      )}

      {/* Update User Dialog */}
      {isUpdateOpen && (
        <div className="h5i-backdrop" onClick={() => setIsUpdateOpen(false)}>
          <div className="h5i-dialog" onClick={(e) => e.stopPropagation()} role="dialog" aria-modal="true">
            <form onSubmit={handleUpdate}>
              <h2>{t('users.edit')}</h2>
              <div className="form-grid">
                <label className="field">
                  <span>{t('users.username')}</span>
                  <input type="text" value={updateForm.username} readOnly />
                </label>
                <label className="field">
                  <span>{t('users.password')}</span>
                  <input
                    type="password"
                    placeholder={t('users.password_placeholder')}
                    value={updateForm.password || ''}
                    onChange={(e) => setUpdateForm({ ...updateForm, password: e.target.value })}
                  />
                </label>
                <label className="field">
                  <span>{t('users.role')}</span>
                  <select
                    value={updateForm.role || 'normal'}
                    onChange={(e) => {
                      const newRole = e.target.value as 'admin' | 'normal';
                      setUpdateForm({
                        ...updateForm,
                        role: newRole,
                        tenantIds: newRole === 'admin' ? [] : updateForm.tenantIds,
                      });
                    }}
                  >
                    <option value="admin">{t('users.role_admin')}</option>
                    <option value="normal">{t('users.role_normal')}</option>
                  </select>
                </label>
                <div className="field" style={{ justifyContent: 'center' }}>
                  <span>{t('users.status')}</span>
                  <label className="check">
                    <input
                      type="checkbox"
                      checked={Boolean(updateForm.isActive)}
                      onChange={(e) => setUpdateForm({ ...updateForm, isActive: e.target.checked })}
                    />
                    <span>{updateForm.isActive ? t('users.status_enabled') : t('users.status_disabled')}</span>
                  </label>
                </div>

                {updateForm.role === 'normal' && (
                  <div className="field wide">
                    <span>{t('users.select_tenants')}</span>
                    <div className="model-picks">
                      {activeTenants.map((tn) => (
                        <label key={tn.id} className="check">
                          <input
                            type="checkbox"
                            checked={(updateForm.tenantIds || []).includes(tn.id)}
                            onChange={(e) => toggleUpdateTenant(tn.id, e.target.checked)}
                          />
                          <span>{tn.name} ({tn.prefix})</span>
                        </label>
                      ))}
                    </div>
                  </div>
                )}
              </div>
              <div className="dialog-actions">
                <button type="button" onClick={() => setIsUpdateOpen(false)}>
                  {t('common.cancel')}
                </button>
                <button type="submit" className="primary">
                  {t('common.save')}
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
              <h2>{t('users.delete_title')}</h2>
              <p>{t('users.confirm_delete')}</p>
              <p><strong style={{ color: 'var(--critical-ink)' }}>{userToDelete}</strong></p>
              <div className="dialog-actions">
                <button type="button" onClick={() => setIsDeleteOpen(false)}>
                  {t('common.cancel')}
                </button>
                <button type="button" className="danger solid" onClick={handleDelete}>
                  {t('users.delete')}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
