import axios from 'axios';
import React, { useState, useEffect, useCallback } from 'react';
import { useTranslation } from 'react-i18next';
import { useNavigate } from 'react-router-dom';

import LocalIcon from '@/components/LocalIcon';
import api from '@/services/api';
import { toast } from '@/utils/toast';

interface OAuthProvider {
  enabled: boolean;
  name: string;
}

interface OAuthProviders {
  google?: OAuthProvider;
  github?: OAuthProvider;
}

export function LoginPage() {
  const { i18n, t } = useTranslation();
  const [username, setUsername] = useState('');
  const [password, setPassword] = useState('');
  const [loading, setLoading] = useState(false);
  const [errorMsg, setErrorMsg] = useState('');
  const [oauthProviders, setOAuthProviders] = useState<OAuthProviders>({});
  const [isDark, setIsDark] = useState(() => window.localStorage.getItem('theme') === 'dark');
  const navigate = useNavigate();

  const handleOAuthCallback = useCallback(() => {
    const urlParams = new window.URLSearchParams(window.location.search);
    const oauth = urlParams.get('oauth');

    if (oauth === 'success') {
      const fragment = window.location.hash.substring(1);
      const fragmentParams = new window.URLSearchParams(fragment);
      const token = fragmentParams.get('token');
      const userId = fragmentParams.get('user_id');
      const uname = fragmentParams.get('username');
      const role = fragmentParams.get('role');

      if (token && userId && uname && role) {
        window.localStorage.setItem('token', token);
        window.localStorage.removeItem('oauth_state');
        toast.success(t('auth.login_success'));
        navigate('/', { replace: true });
      } else {
        toast.error(t('auth.oauth_login_failed'));
        window.history.replaceState({}, document.title, '/login');
      }
    } else if (oauth === 'error') {
      const message = urlParams.get('message') || 'unknown_error';
      window.localStorage.removeItem('oauth_state');

      let errorMessage = t('auth.oauth_login_failed');
      switch (message) {
        case 'oauth_not_enabled':
          errorMessage = 'OAuth is not enabled on this server';
          break;
        case 'invalid_state':
          errorMessage = 'Invalid OAuth state. Please try again.';
          break;
        case 'missing_parameters':
          errorMessage = 'Missing OAuth parameters';
          break;
        case 'token_exchange_failed':
          errorMessage = 'Failed to exchange OAuth code for token';
          break;
        case 'user_info_failed':
          errorMessage = 'Failed to get user information';
          break;
        case 'user_creation_failed':
          errorMessage = 'Failed to create or update user account';
          break;
        default:
          errorMessage = `OAuth error: ${message}`;
      }

      toast.error(errorMessage);
      window.history.replaceState({}, document.title, '/login');
    }
  }, [t, navigate]);

  useEffect(() => {
    const savedTheme = window.localStorage.getItem('theme');
    document.documentElement.classList.toggle('dark', savedTheme === 'dark');

    const token = window.localStorage.getItem('token');
    if (token) {
      navigate('/');
    }

    handleOAuthCallback();
    loadOAuthProviders();
  }, [navigate, handleOAuthCallback]);

  const loadOAuthProviders = async () => {
    try {
      const response = await api.get('/auth/oauth/providers');
      setOAuthProviders(response.data.providers || {});
    } catch (error) {
      console.warn('Failed to load OAuth providers:', error);
    }
  };

  const handleLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    setLoading(true);
    setErrorMsg('');

    try {
      const response = await api.post('/auth/login', { username, password });
      window.localStorage.setItem('token', response.data.token);
      toast.success(t('auth.login_success'));
      navigate('/');
    } catch (error) {
      if (axios.isAxiosError(error) && error.response?.data?.error) {
        setErrorMsg(error.response.data.error);
        toast.error(error.response.data.error);
      } else {
        setErrorMsg(t('auth.login_failed'));
        toast.error(t('auth.login_failed'));
      }
    } finally {
      setLoading(false);
    }
  };

  const handleOAuthLogin = async (provider: 'google' | 'github') => {
    try {
      const response = await api.get(`/auth/oauth/${provider}/login`);
      window.localStorage.setItem('oauth_state', response.data.state);
      window.location.href = response.data.auth_url;
    } catch (error) {
      if (axios.isAxiosError(error) && error.response?.data?.error) {
        toast.error(error.response.data.error);
      } else {
        toast.error(t('auth.oauth_login_failed'));
      }
    }
  };

  const toggleTheme = () => {
    const nextDark = !isDark;
    setIsDark(nextDark);
    document.documentElement.classList.toggle('dark', nextDark);
    window.localStorage.setItem('theme', nextDark ? 'dark' : 'light');
  };

  const toggleLanguage = () => {
    const nextLang = i18n.language?.startsWith('zh') ? 'en' : 'zh';
    i18n.changeLanguage(nextLang);
    window.localStorage.setItem('i18nextLng', nextLang);
  };

  const appTitle = window.RUNTIME_CONFIG?.title || 'OPC-AI-GATEWAY';
  const appLogo = isDark
    ? (window.RUNTIME_CONFIG?.logoDark || window.RUNTIME_CONFIG?.logo || '/logo-dark.png')
    : (window.RUNTIME_CONFIG?.logo || '/logo.png');

  return (
    <div className="login">
      <form className="card" onSubmit={handleLogin} aria-labelledby="login-title">
        <div className="brand">
          <img src={appLogo} alt={appTitle} />
          <div>
            <span id="login-title">{appTitle}</span>
            <small>tokendance</small>
          </div>
        </div>

        <p>{t('auth.login_to_continue')}</p>

        {errorMsg && (
          <div className="alert" role="alert">
            <div>{errorMsg}</div>
          </div>
        )}

        <label className="field">
          <span>{t('auth.username')}</span>
          <input
            type="text"
            autoComplete="username"
            placeholder={t('auth.username_placeholder')}
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            required
          />
        </label>

        <label className="field">
          <span>{t('auth.password')}</span>
          <input
            type="password"
            autoComplete="current-password"
            placeholder={t('auth.password_placeholder')}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            required
          />
        </label>

        <button type="submit" className="primary" disabled={loading}>
          {loading ? t('common.loading') : t('auth.login')}
        </button>

        {(oauthProviders.google?.enabled || oauthProviders.github?.enabled) && (
          <div className="stack">
            {oauthProviders.google?.enabled && (
              <button type="button" onClick={() => handleOAuthLogin('google')}>
                <LocalIcon icon="simple-icons:google" width={16} height={16} />
                {t('auth.continue_with_google')}
              </button>
            )}
            {oauthProviders.github?.enabled && (
              <button type="button" onClick={() => handleOAuthLogin('github')}>
                <LocalIcon icon="simple-icons:github" width={16} height={16} />
                {t('auth.continue_with_github')}
              </button>
            )}
          </div>
        )}

        <div style={{ display: 'flex', gap: '8px', justifyContent: 'space-between' }}>
          <button type="button" className="small" onClick={toggleTheme}>
            <LocalIcon icon={isDark ? 'lucide:sun' : 'lucide:moon'} width={15} height={15} />
            {isDark ? t('common.light') : t('common.dark')}
          </button>
          <button type="button" className="small" onClick={toggleLanguage}>
            <LocalIcon icon="lucide:languages" width={15} height={15} />
            {i18n.language?.startsWith('zh') ? 'English' : '中文'}
          </button>
        </div>
      </form>
    </div>
  );
}
