import {
  Button,
  Card,
  CardBody,
  CardFooter,
  CardHeader,
  Divider,
  Input,
} from '@heroui/react';
import axios from 'axios';
import {
  AlertCircle,
  Eye,
  EyeOff,
  Languages,
  Lock,
  Moon,
  Sun,
  User,
} from 'lucide-react';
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
  const [showPassword, setShowPassword] = useState(false);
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
    ? window.RUNTIME_CONFIG?.logoDark || window.RUNTIME_CONFIG?.logo || '/logo-dark.png'
    : window.RUNTIME_CONFIG?.logo || '/logo.png';

  return (
    <div className="relative min-h-screen flex items-center justify-center p-4 bg-canvas dark:bg-black text-foreground overflow-hidden">
      {/* Soft pastel decorative circles (reference medspa logo motif) */}
      <div aria-hidden="true" className="pointer-events-none absolute inset-0 overflow-hidden">
        <div className="absolute -top-24 -left-24 w-80 h-80 rounded-full bg-lavender opacity-70 blur-2xl" />
        <div className="absolute -bottom-24 -right-24 w-80 h-80 rounded-full bg-lime opacity-70 blur-2xl" />
      </div>

      <Card
        shadow="none"
        radius="lg"
        className="relative z-10 w-full max-w-[420px] bg-white dark:bg-zinc-900 rounded-[28px] border border-black/[0.05] shadow-[0_16px_48px_rgba(24,24,27,0.08)] p-2"
      >
        <CardHeader className="flex flex-col items-start gap-2 px-6 pt-6 pb-2">
          <div className="flex items-center gap-3">
            <div className="relative w-10 h-10 shrink-0">
              <span className="absolute left-0 top-1 w-7 h-7 rounded-full bg-lavender-strong/80" />
              <span className="absolute right-0 bottom-1 w-7 h-7 rounded-full bg-lime-strong/90 mix-blend-multiply" />
              <img src={appLogo} alt={appTitle} className="absolute inset-0 w-10 h-10 object-contain" />
            </div>
            <div className="leading-tight">
              <h1 id="login-title" className="text-xl font-medium tracking-tight text-foreground">
                {appTitle}
              </h1>
              <div className="text-xs font-medium tracking-wide text-default-600 mt-0.5">
                tokendance
              </div>
            </div>
          </div>
          <p className="text-sm text-default-500 mt-2">{t('auth.login_to_continue')}</p>
        </CardHeader>

        <CardBody className="px-5 py-3">
          <form onSubmit={handleLogin} className="flex flex-col gap-4" aria-labelledby="login-title">
            {errorMsg && (
              <div
                role="alert"
                className="flex items-start gap-2.5 rounded-medium border border-danger/30 bg-danger/10 px-3 py-2.5 text-sm text-danger"
              >
                <AlertCircle className="w-4 h-4 mt-0.5 shrink-0" />
                <span>{errorMsg}</span>
              </div>
            )}

            <Input
              variant="flat"
              radius="lg"
              classNames={{ inputWrapper: 'border-medium bg-white border-[#8e8e96] shadow-none data-[hover=true]:bg-[#ececf1] group-data-[focus=true]:border-lavender-strong' }}
              labelPlacement="outside"
              isRequired
              autoComplete="username"
              label={t('auth.username')}
              placeholder={t('auth.username_placeholder')}
              value={username}
              onValueChange={setUsername}
              startContent={<User className="w-4 h-4 text-default-400" />}
            />

            <Input
              variant="flat"
              radius="lg"
              classNames={{ inputWrapper: 'border-medium bg-white border-[#8e8e96] shadow-none data-[hover=true]:bg-[#ececf1] group-data-[focus=true]:border-lavender-strong' }}
              labelPlacement="outside"
              isRequired
              type={showPassword ? 'text' : 'password'}
              autoComplete="current-password"
              label={t('auth.password')}
              placeholder={t('auth.password_placeholder')}
              value={password}
              onValueChange={setPassword}
              startContent={<Lock className="w-4 h-4 text-default-400" />}
              endContent={
                <button
                  type="button"
                  onClick={() => setShowPassword((v) => !v)}
                  aria-label="Toggle password visibility"
                  className="text-default-400 hover:text-foreground focus:outline-none"
                >
                  {showPassword ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
                </button>
              }
            />

            <Button
              type="submit"
              color="primary"
              radius="full"
              fullWidth
              isLoading={loading}
              className="mt-1 h-10 bg-[#18181b] text-white font-medium shadow-sm"
            >
              {t('auth.login')}
            </Button>

            {(oauthProviders.google?.enabled || oauthProviders.github?.enabled) && (
              <>
                <Divider className="my-1" />
                <div className="flex flex-col gap-2">
                  {oauthProviders.google?.enabled && (
                    <Button
                      variant="bordered"
                      fullWidth
                      startContent={<LocalIcon icon="simple-icons:google" width={16} height={16} />}
                      onPress={() => handleOAuthLogin('google')}
                    >
                      {t('auth.continue_with_google')}
                    </Button>
                  )}
                  {oauthProviders.github?.enabled && (
                    <Button
                      variant="bordered"
                      fullWidth
                      startContent={<LocalIcon icon="simple-icons:github" width={16} height={16} />}
                      onPress={() => handleOAuthLogin('github')}
                    >
                      {t('auth.continue_with_github')}
                    </Button>
                  )}
                </div>
              </>
            )}
          </form>
        </CardBody>

        <CardFooter className="px-5 pb-4 pt-1 flex items-center justify-between gap-2">
          <Button
            size="sm"
            variant="flat"
            radius="full"
            className="bg-default-100 text-default-600"
            startContent={isDark ? <Sun className="w-3.5 h-3.5" /> : <Moon className="w-3.5 h-3.5" />}
            onPress={toggleTheme}
          >
            {isDark ? t('common.light') : t('common.dark')}
          </Button>
          <Button
            size="sm"
            variant="flat"
            radius="full"
            className="bg-default-100 text-default-600"
            startContent={<Languages className="w-3.5 h-3.5" />}
            onPress={toggleLanguage}
          >
            {i18n.language?.startsWith('zh') ? 'English' : '中文'}
          </Button>
        </CardFooter>
      </Card>
    </div>
  );
}
